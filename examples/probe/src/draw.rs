//! The probe's draw-argument log and marker mode.
//!
//! At each call of a draw-argument export, the probe compares the array on entry with
//! what it left there after its previous call to that export, and logs the entries
//! that differ in a `D` line ([`format::write_draw`](crate::format::write_draw)).
//! Entries are compared bit for bit, so `-0.0` differs from `0.0`. Before the first
//! call of a spawn the kept copy is all zeros, so the first call lists every entry
//! that is not `+0.0`. Only the first [`TRACKED_ARGS`] entries of an array are
//! compared and logged.
//!
//! The marker mode is armed by an internal fuel within
//! [`ARM_TOLERANCE_KG`] of [`DRAW_FUEL_KG`] at the
//! start call, in any start kind. In it, the probe writes [`MARKER`] to every entry
//! of every draw-argument array after each call, so the next call's `D` line lists
//! the entries DCS changed in between. Every number here is a made-up round test
//! value.

use dcs_efm::{DrawArgs, Export};

use crate::lift::ARM_TOLERANCE_KG;

/// The internal fuel that arms the marker mode, kg. Test value, away from the lift
/// mode's markers.
pub const DRAW_FUEL_KG: f64 = 140.0;
/// The value the marker mode writes to every entry. Test value.
pub const MARKER: f32 = 0.25;
/// Entries per array the probe compares and logs: twice the 1024 DCS passes to
/// `ed_fm_set_draw_args_v2` [seen in DCS 2.9.33: every call in `fixtures/dcs/`].
pub const TRACKED_ARGS: usize = 2048;

/// The draw-argument exports, in the order of [`Draw`]'s copies.
const EXPORTS: [Export; 4] = [
    Export::SetDrawArgs,
    Export::SetDrawArgsV2,
    Export::SetFc3CockpitDrawArgs,
    Export::SetFc3CockpitDrawArgsV2,
];

/// The draw-argument export of a call, from whether it is the cockpit's and whether
/// its array is v2.
pub fn export(cockpit: bool, args: &DrawArgs<'_>) -> Export {
    match (cockpit, args.is_v2()) {
        (false, false) => Export::SetDrawArgs,
        (false, true) => Export::SetDrawArgsV2,
        (true, false) => Export::SetFc3CockpitDrawArgs,
        (true, true) => Export::SetFc3CockpitDrawArgsV2,
    }
}

/// One spawn's draw state: the marker mode and a copy of each export's array as the
/// probe left it.
pub struct Draw {
    marker: bool,
    left: Box<[[f32; TRACKED_ARGS]]>,
}

impl Draw {
    /// Not armed, every copy zero. Allocates.
    pub fn new() -> Self {
        Self {
            marker: false,
            left: vec![[0.0; TRACKED_ARGS]; EXPORTS.len()].into_boxed_slice(),
        }
    }

    /// The start call: arms the marker mode if `fuel_kg` is near [`DRAW_FUEL_KG`].
    pub fn start(&mut self, fuel_kg: f64) {
        self.marker = (fuel_kg - DRAW_FUEL_KG).abs() <= ARM_TOLERANCE_KG;
    }

    /// Whether the marker mode is armed.
    pub fn marker(&self) -> bool {
        self.marker
    }

    /// One call of `export` with `args`. Calls `log` with the entries that differ
    /// from the kept copy if there is at least one, then writes [`MARKER`] in the
    /// marker mode, then keeps a copy of the array. Does not allocate.
    pub fn call(
        &mut self,
        export: Export,
        args: &mut DrawArgs<'_>,
        log: impl FnOnce(&mut dyn Iterator<Item = (usize, f32)>),
    ) {
        let Some(slot) = EXPORTS.iter().position(|&e| e == export) else {
            return;
        };
        let left = &mut self.left[slot];
        let n = args.len().min(TRACKED_ARGS);
        let changed = |i: usize| {
            let v = args.get(i).unwrap_or(0.0);
            (v.to_bits() != left[i].to_bits()).then_some((i, v))
        };
        if (0..n).any(|i| changed(i).is_some()) {
            log(&mut (0..n).filter_map(changed));
        }
        if self.marker {
            for i in 0..args.len() {
                args.set(i, MARKER);
            }
        }
        for (i, l) in left.iter_mut().enumerate().take(n) {
            *l = args.get(i).unwrap_or(0.0);
        }
    }
}

impl Default for Draw {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(d: &mut Draw, e: Export, a: &mut [f32]) -> Option<Vec<(usize, f32)>> {
        let mut got = None;
        d.call(e, &mut DrawArgs::v2(a), |it| got = Some(it.collect()));
        got
    }

    #[test]
    fn lists_what_changed_since_the_probe_left_it() {
        let mut d = Draw::new();
        let mut a = [0.0f32; 8];
        let e = Export::SetDrawArgsV2;
        assert_eq!(entries(&mut d, e, &mut a), None);
        a[3] = 0.5;
        a[5] = -0.0;
        assert_eq!(entries(&mut d, e, &mut a), Some(vec![(3, 0.5), (5, -0.0)]));
        assert_eq!(entries(&mut d, e, &mut a), None);
        // Each export keeps its own copy.
        let mut b = [0.0f32; 8];
        assert_eq!(
            entries(&mut d, Export::SetFc3CockpitDrawArgsV2, &mut b),
            None
        );
    }

    #[test]
    fn the_marker_mode_writes_the_marker_and_logs_changes_to_it() {
        let mut d = Draw::new();
        d.start(DRAW_FUEL_KG + 0.4);
        assert!(d.marker());
        let mut a = [0.0f32; 4];
        let e = Export::SetDrawArgsV2;
        assert_eq!(entries(&mut d, e, &mut a), None);
        assert_eq!(a, [MARKER; 4]);
        a[1] = 1.0;
        assert_eq!(entries(&mut d, e, &mut a), Some(vec![(1, 1.0)]));
        assert_eq!(a, [MARKER; 4]);
        d.start(DRAW_FUEL_KG + 0.6);
        assert!(!d.marker());
    }

    #[test]
    fn entries_past_the_tracked_count_are_not_compared() {
        let mut d = Draw::new();
        let mut a = vec![0.0f32; TRACKED_ARGS + 2];
        a[TRACKED_ARGS] = 1.0;
        assert_eq!(entries(&mut d, Export::SetDrawArgsV2, &mut a), None);
    }
}
