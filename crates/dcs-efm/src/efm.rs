//! The `Efm` trait: one aircraft's side of ED's EFM API.

use crate::trace::CallRecord;
use crate::types::{
    Atmosphere, BalanceState, BodyState, Clouds, Command, DcsConfig, DebugText, DrawArgs, FmParam,
    Loads, MassChange, MassState, PostFeedback, SimEvent, SimEventIn, SimEventOut, StartKind,
    Surface, Vec3, WorldState,
};

/// An aircraft's flight model, as DCS sees it through ED's EFM API.
///
/// All values are in aerospace axes (body x forward, y right, z down; world north,
/// east, down) and SI units. [`export_efm!`](crate::export_efm) creates one instance
/// at each `ed_fm_configure` and drops it at `ed_fm_release`.
///
/// Every method but [`configure`](Efm::configure) has a default DCS accepts: a
/// neutral value, `false`, `None` or nothing. Every method but `configure` must not
/// allocate or block: DCS calls them inside its frame.
///
/// A panic in a method is caught. The call returns its neutral result and the
/// instance is poisoned; at the next `ed_fm_simulate` the binding drops it and
/// restarts the aircraft once (see [`Host`](crate::Host)).
pub trait Efm: Sized + Send + 'static {
    /// `ed_fm_configure`: create the aircraft. May allocate.
    fn configure(cfg: &DcsConfig<'_>) -> Self;

    /// Every call DCS makes, in DCS's raw values, after the binding has answered it.
    /// Also called when no instance exists. Must not allocate after `configure`.
    fn trace(_rec: &CallRecord<'_>) {}

    /// `ed_fm_cold_start`, `ed_fm_hot_start`, `ed_fm_hot_start_in_air`.
    fn start(&mut self, _kind: StartKind) {}

    /// `ed_fm_make_balance`. Return true after writing the balanced state into `s`;
    /// DCS then forces that state on the aircraft [ED header].
    fn balance(&mut self, _s: &mut BalanceState) -> bool {
        false
    }

    /// `ed_fm_set_current_state`.
    fn set_world_state(&mut self, _s: &WorldState) {}

    /// `ed_fm_set_current_state_body_axis`.
    fn set_body_state(&mut self, _s: &BodyState) {}

    /// `ed_fm_set_current_mass_state`.
    fn set_mass_state(&mut self, _m: &MassState) {}

    /// `ed_fm_set_atmosphere`.
    fn set_atmosphere(&mut self, _a: &Atmosphere) {}

    /// `ed_fm_set_surface`.
    fn set_surface(&mut self, _s: &Surface) {}

    /// `ed_fm_set_clouds_density`.
    fn set_clouds(&mut self, _c: &Clouds) {}

    /// `ed_fm_set_command`.
    fn command(&mut self, _c: Command) {}

    /// `ed_fm_simulate`: one step of `dt` seconds. The binding answers
    /// `ed_fm_add_local_force` and `ed_fm_add_local_moment` with the result until the
    /// next step.
    fn simulate(&mut self, _dt: f64) -> Loads {
        Loads::ZERO
    }

    /// `ed_fm_change_mass`: the next mass change, or `None` when there is none.
    /// The binding calls it once per DCS call, while it returns `Some`.
    ///
    /// DCS removes no mass when a part detaches: on the stock `MI-24W` shape, with
    /// a weak, droppable TAIL cell (55) on a type with no damage-model errors,
    /// `ed_fm_on_damage` took cell 55 to 0 at the third of five blasts, DCS set
    /// draw argument 81 in the next frame, the tail boom broke off, the probe lived
    /// to the end of the spawn 22 s later, and DCS reported the same mass, CG and
    /// inertia in every `ed_fm_set_current_mass_state` before and after, while the
    /// probe pushed no change \[seen in DCS 2.9.34.31370\]
    /// (`fixtures/dcs/detach-fixed.log`; also `fixtures/dcs/detach.log`, a type
    /// with a "Corrupt damage model"). Whether a DLL that pushes a negative change
    /// here then removes the mass once, and whether a mod can give a droppable part
    /// a mass that DCS removes itself, is \[unverified\]. Through damage that destroyed the probe
    /// on the `uh-60a` shape, the mass also stayed the same up to the frame before
    /// the last burst (`fixtures/dcs/damage.log`).
    fn next_mass_change(&mut self) -> Option<MassChange> {
        None
    }

    /// `ed_fm_get_param`.
    fn param(&self, _p: FmParam) -> f64 {
        0.0
    }

    /// `ed_fm_set_draw_args` and `ed_fm_set_draw_args_v2`.
    ///
    /// DCS writes some entries itself before the call, and the DLL's writes there
    /// are overwritten at the next call: 0-6, 50, 76, 77, 134-136, 324 and 325 at
    /// every call (324 and 325 with a value that differs at each spawn); 41 after
    /// each cockpit draw call; 459, 460, 523 and 524 at 50 Hz; and 0, 3, 5, 27, 32,
    /// 445, 465, 481 and 482 at a spawn's first call \[seen in DCS\] (DCS 2.9.34,
    /// stock UH-60A shape, a probe tipped about 0.7 rad in bank:
    /// `fixtures/dcs/draw.log`; `fake::DCS_DRAW_ARGS` and the lists beside it). 460
    /// adds 0.005 per tick to what the array holds. In an undamaged spawn DCS left
    /// every other entry as the DLL wrote it; after damage it also ramped 50, 459
    /// and 99 \[seen in DCS\] (raw log only). The values may depend on the shape, and
    /// what each entry draws is \[unverified\].
    fn draw_args(&self, _out: &mut DrawArgs<'_>) {}

    /// `ed_fm_set_fc3_cockpit_draw_args` and its `_v2`.
    fn fc3_cockpit_draw_args(&self, _out: &mut DrawArgs<'_>) {}

    /// `ed_fm_get_shake_amplitude`.
    fn shake_amplitude(&self) -> f64 {
        0.0
    }

    /// `ed_fm_set_internal_fuel`, kg.
    fn set_internal_fuel(&mut self, _kg: f64) {}

    /// `ed_fm_get_internal_fuel`, kg.
    fn internal_fuel(&self) -> f64 {
        0.0
    }

    /// `ed_fm_set_external_fuel`: station, kg, position in body axes.
    fn set_external_fuel(&mut self, _station: i32, _kg: f64, _pos_body: Vec3) {}

    /// `ed_fm_get_external_fuel`, kg.
    fn external_fuel(&self) -> f64 {
        0.0
    }

    /// `ed_fm_refueling_add_fuel`. The default does what the header says DCS does
    /// when the export is missing: `set_internal_fuel(internal_fuel() + kg)`.
    ///
    /// A ground-crew refuel of a parked aircraft with engines off arrives as calls
    /// of 2.0 each, one every 16-17 frames (about 0.1 s of model time: 10 calls,
    /// so 20 of the amount, per second of model time). The first call comes about
    /// 12.4-13.2 s of model time after the ground-crew dialog's OK \[seen in DCS\]
    /// (DCS 2.9.34.31370: the four refuel fixtures below, with the OK times in
    /// the session notes behind them). The ground-crew dialog requests a
    /// total fuel of `slider / 100 * MaxFuelWeight` kg (read from ED's files).
    /// DCS stops the calls on the fuel the DLL reports through
    /// [`internal_fuel`](Self::internal_fuel), not on the sum of what it sent: it
    /// calls again while the report is 4 kg or more under the request and stops
    /// once it is 3 kg or less under. A DLL that reports no rise gets calls until
    /// its spawn ends. So report the fuel in kg, every refueled amount in it.
    ///
    /// The evidence, all with a 200 kg tank \[seen in DCS\] (DCS 2.9.34.31370):
    /// the report stopped at 198 of a 200 kg request after 148 sent
    /// (`fixtures/dcs/refuel-stop.log`), at 98 of a 100 kg request after 48 sent
    /// (`refuel-half.log`), and, from a probe that reported half of each amount,
    /// at 97 of a 100 kg request after 74 sent (`refuel-half-scaled.log`); a
    /// probe that reported 0 got 1,169 calls (`refuel.log`, a probe tipped about
    /// 0.7 rad in bank). A margin that is a share of the request fits neither
    /// pair of stops. Every call was 2.0 and every tank 200 kg, so whether the
    /// margin follows the call's amount or the tank is \[unverified\]. `kg` is
    /// kilograms, as the header's default (`internal_fuel() + kg`) implies; the
    /// stop reads the report, not the amounts, so the traces do not test the
    /// amount's unit \[unverified\].
    fn refuel_add(&mut self, kg: f64) {
        self.set_internal_fuel(self.internal_fuel() + kg);
    }

    /// `ed_fm_suspension_feedback`.
    fn suspension(&mut self, _post: i32, _f: &PostFeedback) {}

    /// `ed_fm_on_damage`: DCS's damage to one element of the airframe.
    ///
    /// `element` is a DCS damage cell id (`damage_cells` in DCS's
    /// `Scripts/Aircrafts/_Common/Damage.lua`, read from ED's files) \[unverified\],
    /// not an index the mod defines. DCS 2.9.34 sent ids 3-82, all below 136, in bursts of 14-16 calls in one frame,
    /// on the main thread, among them cells the mod's `Damage` table does not list;
    /// it may send a cell twice in one frame \[seen in DCS\].
    ///
    /// `integrity` arrives with fractions, always a multiple of 1/160 in the trace.
    /// For the cells the mod's `Damage` table lists it stayed in 0..=1, never rose,
    /// and ended at 0; for the other cells it ran from 0 to 7, and some rose above 1
    /// between hits, so 1 = intact and 0 = destroyed fits only the listed cells
    /// \[seen in DCS\] (`fixtures/dcs/damage.log`, a probe tipped about 0.7 rad in
    /// bank). What a value above 1 means is \[unverified\]. The call that destroys the
    /// aircraft comes in the frame of its `ed_fm_release`, with no `ed_fm_simulate`
    /// after it \[seen in DCS\].
    fn damage(&mut self, _element: i32, _integrity: f64) {}

    /// `ed_fm_repair`.
    fn repair(&mut self) {}

    /// `ed_fm_need_to_be_repaired`.
    fn needs_repair(&self) -> bool {
        false
    }

    /// `ed_fm_pop_simulation_event`: the next event for DCS, or `None`.
    fn next_sim_event(&mut self) -> Option<SimEventOut<'_>> {
        None
    }

    /// `ed_fm_push_simulation_event`: an event from DCS. Return true if handled.
    fn sim_event_in(&mut self, _e: &SimEventIn<'_>) -> bool {
        false
    }

    /// `ed_fm_set_immortal`, `ed_fm_unlimited_fuel`, `ed_fm_set_easy_flight`,
    /// `ed_fm_on_planned_failure`, `ed_fm_set_property_numeric`,
    /// `ed_fm_set_property_string`.
    fn event(&mut self, _e: SimEvent<'_>) {}

    /// `ed_fm_enable_debug_info`.
    fn debug_info(&self) -> bool {
        false
    }

    /// `ed_fm_debug_watch`: text for DCS's watch window at verbosity `level`.
    fn debug_watch(&self, _level: i32, _out: &mut DebugText<'_>) {}
}
